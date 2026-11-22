# C80 — CSS table geometry decisions

Scenario kind: table-geometry

Oracle: the real computed-style engine (`gudea_engine::StyleEngine`) for the
CSS table display values that the frozen `DisplayMode` contract can represent.
Every row builds a real DOM, parses a real stylesheet and computes the style;
a wrong expected value is a hard failure.

Table notation:
* `computed-display`: `tag=<tag>;css=<css>` → the computed `display` value.
  The CSS must contain a single declaration (the harness field separator is `;`).
* `table-geometry`: `tablewidth|cellwidth,…` → cell border boxes
  (`x,y,width,height` per cell, separated by `;`).

| Section | Property |
|---|---|
| display-values | `display: table*` values are computed, not silently dropped |
| ua-defaults | table elements get the documented UA `display` default |
| table-cell-geometry | real layout produces table-cell rectangles |

### display-values
Expected result table:
```text
# name :: mode :: input :: expected
table :: computed-display :: tag=div;css=div { display: table } :: table
inline-table :: computed-display :: tag=div;css=div { display: inline-table } :: inline-table
table-row :: computed-display :: tag=div;css=div { display: table-row } :: table-row
table-cell :: computed-display :: tag=div;css=div { display: table-cell } :: table-cell
header-group :: computed-display :: tag=div;css=div { display: table-header-group } :: table-header-group
row-group :: computed-display :: tag=div;css=div { display: table-row-group } :: table-row-group
footer-group :: computed-display :: tag=div;css=div { display: table-footer-group } :: table-footer-group
unsupported-value :: computed-display :: tag=div;css=div { display: ruby } :: block
```
Oracle: the style engine maps the documented subset of CSS table display values
into the corresponding `DisplayMode` variants. Values outside the frozen enum
(e.g. `ruby`) are rejected by value parsing and leave the UA default in place —
never faked as a table box.
Status: Design complete — machine verified against gudea-engine

### ua-defaults
Expected result table:
```text
# name :: mode :: input :: expected
table-tag :: computed-display :: tag=table :: table
tbody-tag :: computed-display :: tag=tbody :: table-row-group
thead-tag :: computed-display :: tag=thead :: table-header-group
tfoot-tag :: computed-display :: tag=tfoot :: table-footer-group
tr-tag :: computed-display :: tag=tr :: table-row
td-tag :: computed-display :: tag=td :: table-cell
th-tag :: computed-display :: tag=th :: table-cell
caption-tag :: computed-display :: tag=caption :: block
colgroup-tag :: computed-display :: tag=colgroup :: block
col-tag :: computed-display :: tag=col :: inline
span-tag :: computed-display :: tag=span :: inline
```
Oracle: the UA default element table gives `table`/`inline-table` row/cell/group
display modes to table-family elements (`caption`/`colgroup` stay `block`, `col`
stays `inline`); unknown/inline elements are `inline`. An author declaration
overrides the default.
Status: Design complete — machine verified against gudea-engine

### table-cell-geometry
Expected result table:
```text
# name :: mode :: input :: expected
one-cell :: table-geometry :: 200xauto|50 :: 0,0,200,20
two-cells :: table-geometry :: 200xauto|50,50 :: 0,0,100,20;100,0,100,20
three-cells :: table-geometry :: 200x100|60,60,60 :: 0,0,66.6667,20;66.6667,0,66.6667,20;133.3333,0,66.6667,20
```
Oracle: each row builds a real `<table><tbody><tr><td>` DOM with the CSS table
display values, runs `gudea_layout::layout_document` and compares every cell's
border box (`x,y,width,height`) with the expected rectangles. With the
documented fixed-width subset, the table width is distributed evenly across the
cells, so the three-cell row records the resulting fractional widths. No value
is mocked.
Status: Design complete — machine verified against gudea-layout
