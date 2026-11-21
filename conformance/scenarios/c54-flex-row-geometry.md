# C54 — Flexbox geometry: row axis and `justify-content`

Scenario kind: flex

Oracle: the real `gudea-layout` flexbox algorithm. Each `geometry` row is
`name :: geometry :: container|items|options :: expected item border boxes`,
where `container` is `widthxheight` (`auto` allowed), `items` is a comma list of
`widthxheight`, options are `key=value` pairs separated by `;` (`dir`, `justify`,
`wrap`, `gap=<main>,<cross>`, `align`), and each expected rect is
`x,y,width,height` in CSS pixels, in DOM order. All rows use a 200 px viewport,
a block root, `display:flex` on the container and block-level items with
explicit sizes and zero margin/padding/border. The harness calls
`layout_document` with `FixedWidthMeasurer` and asserts each rect within 0.01 px;
every mismatch is a hard failure.

| Scenario | Focus |
|---|---|
| row-flex-start | default main-axis packing |
| row-center / row-flex-end | free space to the center / end |
| row-space-between / row-space-around | distributed free space |
| row-gap | fixed main-axis gap |
| row-reverse / row-reverse-center | reverse flow without reversing DOM order |

### row-flex-start
Expected result table:
```text
# name :: mode :: input :: expected rects
row-flex-start :: geometry :: 200xauto|30x20,30x20,30x20|dir=row;justify=flex-start :: 0,0,30,20;30,0,30,20;60,0,30,20
```
Oracle: three 30 px items fill the 200 px row from the main-start edge; the container's auto height equals the tallest item (20 px).
Status: Design complete — machine verified against gudea-layout

### row-center-and-end
Expected result table:
```text
# name :: mode :: input :: expected rects
row-center :: geometry :: 200xauto|30x20,30x20|dir=row;justify=center :: 70,0,30,20;100,0,30,20
row-flex-end :: geometry :: 200xauto|30x20,30x20|dir=row;justify=flex-end :: 140,0,30,20;170,0,30,20
```
Oracle: free space is 200 − (2 × 30) = 140 px; `center` splits it into a 70 px lead, `flex-end` puts all 140 px before the first item.
Status: Design complete — machine verified against gudea-layout

### row-distributed
Expected result table:
```text
# name :: mode :: input :: expected rects
row-space-between :: geometry :: 200xauto|30x20,30x20,30x20|dir=row;justify=space-between :: 0,0,30,20;85,0,30,20;170,0,30,20
row-space-around :: geometry :: 200xauto|30x20,30x20|dir=row;justify=space-around :: 35,0,30,20;135,0,30,20
```
Oracle: `space-between` places 110 px of free space equally into the 2 gaps (55 px each); `space-around` gives each of the 2 items a 35 px lead and a 70 px extra gap, so the last item ends at 165 px with a 35 px trailing gap.
Status: Design complete — machine verified against gudea-layout

### row-gap
Expected result table:
```text
# name :: mode :: input :: expected rects
row-gap-10 :: geometry :: 200xauto|30x20,30x20,30x20|dir=row;justify=flex-start;gap=10,0 :: 0,0,30,20;40,0,30,20;80,0,30,20
```
Oracle: `column-gap` is the main-axis gap in a row container; it is added between adjacent items only (never at the edges).
Status: Design complete — machine verified against gudea-layout

### row-reverse
Expected result table:
```text
# name :: mode :: input :: expected rects
row-reverse-start :: geometry :: 200xauto|30x20,30x20,30x20|dir=row-reverse;justify=flex-start :: 170,0,30,20;140,0,30,20;110,0,30,20
row-reverse-center :: geometry :: 200xauto|30x20,30x20,30x20|dir=row-reverse;justify=center :: 115,0,30,20;85,0,30,20;55,0,30,20
```
Oracle: reverse direction changes the main-start edge to the container's right edge while DOM order is preserved; centering therefore adds a 55 px lead from that right edge.
Status: Design complete — machine verified against gudea-layout
