# C56 — Flexbox geometry: `align-items` cross-axis alignment

Scenario kind: flex

Oracle: the real `gudea-layout` flexbox cross-axis placement, expressed with the
c54/c55 result-table grammar. The cross size of each flex line is the largest
outer cross size of its items; `align-items` then offsets each item inside that
line. Every expected `x,y,width,height` border box is asserted against
`layout_document` + `FixedWidthMeasurer` within 0.01 px.

| Scenario | Focus |
|---|---|
| align-center | shorter item centered in a 40 px line |
| align-flex-start / flex-end | packed to either cross edge |
| align-stretch | auto cross size stretched to the line cross size |
| column-cross-axis | `align-items` acts on the horizontal axis in a column |

### align-center
Expected result table:
```text
# name :: mode :: input :: expected rects
align-center :: geometry :: 200xauto|30x20,30x40|dir=row;align=center :: 0,10,30,20;30,0,30,40
```
Oracle: the line's cross size is 40 px; the 20 px item is offset by (40 − 20) / 2 = 10 px while the 40 px item starts at y = 0.
Status: Design complete — machine verified against gudea-layout

### align-flex-start-and-end
Expected result table:
```text
# name :: mode :: input :: expected rects
align-flex-start :: geometry :: 200xauto|30x20,30x40|dir=row;align=flex-start :: 0,0,30,20;30,0,30,40
align-flex-end :: geometry :: 200xauto|30x20,30x40|dir=row;align=flex-end :: 0,20,30,20;30,0,30,40
```
Oracle: `flex-start` aligns each item's cross-start edge with the line's cross-start (y = 0); `flex-end` aligns the 20 px item's bottom with the 40 px line (y = 20).
Status: Design complete — machine verified against gudea-layout

### align-stretch
Expected result table:
```text
# name :: mode :: input :: expected rects
align-stretch-auto :: geometry :: 200xauto|30xauto,30x40|dir=row;align=stretch :: 0,0,30,40;30,0,30,40
```
Oracle: only an item with an `auto` cross size stretches; the 40 px item sets the line cross size and both items end up 40 px tall.
Status: Design complete — machine verified against gudea-layout

### column-cross-axis
Expected result table:
```text
# name :: mode :: input :: expected rects
column-align-center :: geometry :: 200x100|20x10,40x10|dir=column;align=center :: 10,0,20,10;0,10,40,10
```
Oracle: in a column container the cross axis is horizontal; the 20 px-wide item is centered in the 40 px-wide line (x = 10) while the 40 px item starts at x = 0. The main axis remains vertical (y = 0 then 10).
Status: Design complete — machine verified against gudea-layout
