# C55 — Flexbox geometry: columns, wrapping and gaps

Scenario kind: flex

Oracle: the real `gudea-layout` flexbox algorithm (same result-table grammar as
c54). Column rows use the vertical axis as main axis; wrapping rows check that
item accumulation, per-line `justify-content` and both gap axes produce the
stated border boxes. All numbers are CSS pixels and every rect is asserted within
0.01 px against `layout_document` + `FixedWidthMeasurer` on a 200 px viewport.

| Scenario | Focus |
|---|---|
| column-auto-height | vertical stacking with indefinite main size |
| column-reverse | reverse vertical flow with a definite height |
| wrap-with-gaps | line breaking plus row/column gaps |
| wrap-space-between | distribution is per line |
| column-wrap | column direction uses `row-gap` as its main gap |
| reverse-wrap | reversing and wrapping combined |

### column-auto-height
Expected result table:
```text
# name :: mode :: input :: expected rects
column-auto :: geometry :: 200xauto|30x20,30x20,30x20|dir=column :: 0,0,30,20;0,20,30,20;0,40,30,20
```
Oracle: with an indefinite main size, items stack from the top edge in DOM order at their explicit 20 px heights.
Status: Design complete — machine verified against gudea-layout

### column-reverse
Expected result table:
```text
# name :: mode :: input :: expected rects
column-reverse-100 :: geometry :: 200x100|30x20,30x20,30x20|dir=column-reverse :: 0,80,30,20;0,60,30,20;0,40,30,20
```
Oracle: with a definite 100 px height, the first item starts at the bottom edge (y = 100 − 20) and subsequent items walk upward; DOM order is preserved.
Status: Design complete — machine verified against gudea-layout

### wrap-with-gaps
Expected result table:
```text
# name :: mode :: input :: expected rects
wrap-row-column-gaps :: geometry :: 100xauto|30x20,30x20,30x20|dir=row;wrap=wrap;gap=10,5 :: 0,0,30,20;40,0,30,20;0,25,30,20
wrap-space-between :: geometry :: 100xauto|30x20,30x20,30x20|dir=row;wrap=wrap;justify=space-between;gap=10,0 :: 0,0,30,20;70,0,30,20;0,20,30,20
```
Oracle: in a 100 px row container, two 30 px items plus a 10 px gap fit (70 px) and the third wraps. The 5 px row gap separates the two lines (second line starts at y = 20 + 5). `space-between` distributes the 30 px leftover *within* the first line only, so the second item moves to x = 70 while the wrapped single item stays at the line start.
Status: Design complete — machine verified against gudea-layout

### column-wrap
Expected result table:
```text
# name :: mode :: input :: expected rects
column-wrap-gaps :: geometry :: 200x30|20x10,20x10,20x10|dir=column;wrap=wrap;gap=4,8 :: 0,0,20,10;0,14,20,10;28,0,20,10
```
Oracle: in column direction `row-gap` (4 px) is the main-axis gap and `column-gap` (8 px) separates wrapped columns. The first column fits two 10 px items plus 4 px in 30 px; the third item wraps into a new column at x = 20 + 8 = 28.
Status: Design complete — machine verified against gudea-layout

### reverse-wrap
Expected result table:
```text
# name :: mode :: input :: expected rects
reverse-wrap :: geometry :: 70xauto|30x20,30x20,30x20|dir=row-reverse;wrap=wrap :: 40,0,30,20;10,0,30,20;40,20,30,20
```
Oracle: a 70 px row holds two 30 px items laid out from the right edge (x = 40 then 10); the third wraps to the second line at the same right-aligned start x = 40.
Status: Design complete — machine verified against gudea-layout
